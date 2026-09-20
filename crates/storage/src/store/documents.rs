use super::{
    append_doc, append_f64, append_json_string, changed_tables, cols_are_in_table_order,
    combine_rollback, compile_count, compile_page_read, decode_cursor, durable_doc_data,
    encode_cursor, hex, int_at, is_data_only_id, is_valid_ident, key_positions, lock,
    materialized_row, millis, order_col_value_at, origin_key, read_count_key, read_count_params,
    read_page_key, read_page_params, read_page_shape, real_at, resolve_pending_commit_ts,
    row_changes, sql, text_at, text_ref_at, text_value, validate_ident,
    validate_table_commit_source, wall_ms, wall_ns, Arc, ColValue, CommitOptions, CommitResult,
    CountSpec, DeleteIn, Digest, DocWrite, EmbeddedStore, FxHashMap, MergeField, OriginKind, Page,
    Projection, ReadSpec, RowChange, RowChangeOp, RowKey, Sha256, StorageError, TableDef,
    TablePlacement, Value, WriteBatch, DEFAULT_READ_PAGE, READ_CAP,
};
#[cfg(any(debug_assertions, test, feature = "testkit"))]
use super::{blob_at, rev_lifecycle_at, row_to_rev_frontier, FxHashSet, RevKey, RevState};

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
}

/// The CRDT fields a document page materialises. `disclosed` is the caller's declared field set;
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
    pub fn doc_read(&self, table: &str, id: &str) -> Result<Option<String>, StorageError> {
        self.doc_read_fields(table, id, None)
    }

    /// Reads one document, materialising only the CRDT `fields` the caller discloses (`None` keeps
    /// every declared field). Undisclosed fields are still hidden from results by the read guard.
    pub fn doc_read_fields(
        &self,
        table: &str,
        id: &str,
        fields: Option<&[String]>,
    ) -> Result<Option<String>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.doc_read_fields_unlocked(table, id, fields)
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn doc_data_read(&self, table: &str, id: &str) -> Result<Option<String>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.doc_data_read_unlocked(table, id)
    }

    pub(super) fn doc_data_read_unlocked(
        &self,
        table: &str,
        id: &str,
    ) -> Result<Option<String>, StorageError> {
        let table = self.runtime(table)?;
        self.driver.run_row(
            &table.read_sql,
            vec![
                text_value(self.identity_key.read()),
                text_value(id.to_owned()),
            ],
            |row| text_at(row, 2),
        )
    }

    pub(super) fn doc_read_unlocked(
        &self,
        table: &str,
        id: &str,
    ) -> Result<Option<String>, StorageError> {
        self.doc_read_fields_unlocked(table, id, None)
    }

    pub(super) fn doc_read_fields_unlocked(
        &self,
        table: &str,
        id: &str,
        fields: Option<&[String]>,
    ) -> Result<Option<String>, StorageError> {
        let table = self.runtime(table)?;
        debug_assert!(is_valid_ident(&table.def.name));
        let params = vec![
            text_value(self.identity_key.read()),
            text_value(id.to_owned()),
        ];
        let stored = self.driver.run_row(&table.read_sql, params, |row| {
            let mut text = String::new();
            append_doc(&mut text, row)?;
            Ok(text)
        })?;
        let selected = page_merge_fields(&table.def, fields);
        stored
            .as_deref()
            .map(|row| self.materialize_merge_row_fields_unlocked(&table.def, &selected, id, row))
            .transpose()
    }

    pub fn doc_version_read(&self, table: &str, id: &str) -> Result<Option<i64>, StorageError> {
        validate_ident(table)?;
        let _guard = lock(&self.operation_lock);
        Ok(self.remote_doc_read_unlocked(table, id)?.and_then(|state| {
            state
                .logical_clock
                .is_finite()
                .then_some(millis(state.logical_clock))
        }))
    }

    pub fn doc_page_read(&self, spec: &ReadSpec) -> Result<Page, StorageError> {
        self.read_page(spec, Projection::Docs)
    }

    pub fn key_page_read(&self, spec: &ReadSpec) -> Result<Page, StorageError> {
        self.read_page(spec, Projection::Keys)
    }

    pub fn doc_count_read(&self, spec: &CountSpec) -> Result<Option<i64>, StorageError> {
        let table = self.def(&spec.table)?;
        let plan = self.plan(read_count_key(spec), || compile_count(spec, &table))?;
        if !plan.exact {
            return Ok(None);
        }
        let mut params = vec![text_value(self.identity_key.read())];
        params.extend(read_count_params(spec, &table)?);
        let _guard = lock(&self.operation_lock);
        let n = self
            .driver
            .run_row(&plan.sql, params, |row| int_at(row, 0))?;
        Ok(Some(n.unwrap_or(0)))
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the bounded SQL scan and its cursor/result assembly share one transaction boundary"
    )]
    pub(super) fn read_page(
        &self,
        spec: &ReadSpec,
        projection: Projection,
    ) -> Result<Page, StorageError> {
        let table = self.def(&spec.table)?;
        let page_size = spec.page_size.unwrap_or(DEFAULT_READ_PAGE);
        if page_size == 0 || page_size > READ_CAP {
            return Err(StorageError::Unsatisfiable(format!(
                "scan: page size {page_size} outside 1..={READ_CAP}"
            )));
        }
        let shape = read_page_shape(spec);
        let cursor_values = match (&spec.cursor, &spec.resume_after_key) {
            (Some(_), Some(_)) => {
                return Err(StorageError::InvalidCursor(
                    "cursor and resume_after_key are mutually exclusive".to_owned(),
                ));
            }
            (Some(cursor), None) => Some(decode_cursor(cursor, &shape)?),
            (None, Some(key)) => Some(key.clone()),
            (None, None) => None,
        };
        let resume = cursor_values.is_some();
        let plan = self.plan(read_page_key(spec, projection, resume), || {
            compile_page_read(spec, &table, projection, resume)
        })?;
        let positions = key_positions(&plan.columns, projection);

        let mut params = vec![text_value(self.identity_key.read())];
        params.extend(read_page_params(
            spec,
            &table,
            cursor_values.as_deref(),
            page_size,
        )?);

        let mut count = 0usize;
        let mut last_keys: Option<Vec<ColValue>> = None;
        let mut docs = Vec::new();
        let mut ids = String::from("[");
        let mut cts = String::from("[");
        let mut page_local_ids: Vec<String> = Vec::new();
        {
            let _guard = lock(&self.operation_lock);
            self.driver.run_rows(&plan.sql, params, |row| {
                if count + 1 == page_size {
                    last_keys = Some(
                        plan.columns
                            .iter()
                            .zip(&positions)
                            .map(|(col, &i)| order_col_value_at(row, i, col))
                            .collect::<Result<_, _>>()?,
                    );
                }
                if count < page_size {
                    match projection {
                        Projection::Docs => {
                            let id = text_ref_at(row, 0)?.to_owned();
                            let mut stored = String::new();
                            append_doc(&mut stored, row)?;
                            page_local_ids.push(id.clone());
                            docs.push((id, stored));
                        }
                        Projection::Keys => {
                            if count > 0 {
                                ids.push(',');
                                cts.push(',');
                            }
                            append_json_string(&mut ids, text_ref_at(row, 0)?);
                            append_f64(&mut cts, real_at(row, 1)?)?;
                        }
                    }
                }
                count += 1;
                Ok(())
            })?;
        }

        let text = match projection {
            Projection::Docs => {
                let fields = page_merge_fields(&table, spec.merge.as_deref());
                let rows = self.materialize_merge_rows_fields_unlocked(&table, &fields, &docs)?;
                let mut text = String::from("[");
                for (index, row) in rows.iter().enumerate() {
                    if index > 0 {
                        text.push(',');
                    }
                    text.push_str(row);
                }
                text.push(']');
                text
            }
            Projection::Keys => {
                ids.push(']');
                cts.push(']');
                format!("{{\"ids\":{ids},\"cts\":{cts}}}")
            }
        };
        let cursor = if count > page_size {
            let keys = last_keys.ok_or(StorageError::Decode {
                expected: "cursor key values",
                index: 0,
                got: "missing last page row".to_owned(),
            })?;
            Some(encode_cursor(&shape, &keys))
        } else {
            None
        };
        let versions = self.page_versions(&spec.table, &page_local_ids)?;
        let local_fields = self.page_local_fields(&spec.table, &page_local_ids)?;
        Ok(Page {
            text,
            cursor,
            versions,
            local_fields,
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
        let definition = self.def(table)?;
        if local_ids.is_empty()
            || definition.placement != TablePlacement::Replicated
            || definition.local_fields.is_empty()
        {
            return Ok(fields);
        }
        let _guard = lock(&self.operation_lock);
        for chunk in local_ids.chunks(super::PAGE_READ_BATCH_IDS) {
            let mut params = vec![
                text_value(self.identity_key.read()),
                text_value(table.to_owned()),
            ];
            params.extend(chunk.iter().map(|id| text_value(id.clone())));
            self.driver.run_rows(
                &sql::merge_state::read_page_local_fields(chunk.len()),
                params,
                |row| {
                    let local_id = text_at(row, 0)?;
                    let field = text_at(row, 1)?;
                    let value = serde_json::from_str(&text_at(row, 2)?).map_err(|error| {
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

    pub fn local_fields_read(
        &self,
        table: &str,
        id: &str,
    ) -> Result<serde_json::Map<String, serde_json::Value>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.local_fields_read_unlocked(table, id)
    }

    pub(super) fn local_fields_read_unlocked(
        &self,
        table: &str,
        id: &str,
    ) -> Result<serde_json::Map<String, serde_json::Value>, StorageError> {
        validate_ident(table)?;
        let definition = self.def(table)?;
        if definition.placement != TablePlacement::Replicated {
            return Ok(serde_json::Map::new());
        }
        let mut fields = serde_json::Map::new();
        self.driver.run_rows(
            sql::merge_state::read_local_fields(),
            vec![
                text_value(self.identity_key.read()),
                text_value(table.to_owned()),
                text_value(id.to_owned()),
            ],
            |row| {
                let field = text_at(row, 0)?;
                let value = serde_json::from_str(&text_at(row, 1)?).map_err(|error| {
                    StorageError::Decode {
                        expected: "device field JSON",
                        index: 1,
                        got: error.to_string(),
                    }
                })?;
                fields.insert(field, value);
                Ok(())
            },
        )?;
        Ok(fields)
    }

    pub(super) fn page_versions(
        &self,
        table: &str,
        local_ids: &[String],
    ) -> Result<std::collections::BTreeMap<String, i64>, StorageError> {
        let mut versions = std::collections::BTreeMap::new();
        validate_ident(table)?;
        let _guard = lock(&self.operation_lock);
        for chunk in local_ids.chunks(super::PAGE_READ_BATCH_IDS) {
            let mut params = vec![
                text_value(self.identity_key.read()),
                text_value(table.to_owned()),
            ];
            params.extend(chunk.iter().map(|id| text_value(id.clone())));
            self.driver.run_rows(
                &sql::projections::read_page_versions(chunk.len()),
                params,
                |row| {
                    let local_id = text_at(row, 0)?;
                    let logical_clock = real_at(row, 1)?;
                    if logical_clock.is_finite() {
                        versions.insert(local_id, millis(logical_clock));
                    }
                    Ok(())
                },
            )?;
        }
        Ok(versions)
    }

    #[allow(
        clippy::needless_pass_by_value,
        reason = "FFI callers transfer the decoded batch into this transaction boundary"
    )]
    pub fn commit(
        &self,
        batch: WriteBatch,
        options: &CommitOptions,
    ) -> Result<CommitResult, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_begin_unlocked()?;
        let written = (|| {
            let requires_commit_ts = options.commit_ts
                || options.mutation_result_commit_ts
                || options
                    .push
                    .as_ref()
                    .is_some_and(|push| push.after_images_commit_ts)
                || !batch.commit_ts_doc_writes.is_empty()
                || !batch.commit_ts_local_field_writes.is_empty();
            if requires_commit_ts {
                let mut batch = batch;
                let mut options = options.clone();
                let timestamp = self.commit_ts_allocate_unlocked()?;
                resolve_pending_commit_ts(&mut batch, &mut options, timestamp)?;
                self.commit_unlocked(&batch, &options).map(|mut result| {
                    result.commit_ts = Some(timestamp);
                    result
                })
            } else {
                self.commit_unlocked(&batch, options)
            }
        })();

        match written {
            Ok(mut result) => match self.transaction_commit_unlocked() {
                Ok(()) => {
                    result.wal_checkpoint_due = self.wal_checkpoint_due_unlocked()?;
                    Ok(result)
                }
                Err(e) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    self.rolled_back_unlocked();
                    if self.commit_has_unlocked(result.commit_seq)? {
                        Ok(result)
                    } else {
                        Err(combine_rollback(e, rolled))
                    }
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.rolled_back_unlocked();
                Err(combine_rollback(e, rolled))
            }
        }
    }

    #[allow(
        clippy::too_many_arguments,
        clippy::needless_pass_by_value,
        reason = "the zero-copy FFI entry mirrors the fixed encoded write wire shape"
    )]
    pub fn commit_one_doc_write_encoded(
        &self,
        table: String,
        id: String,
        data: String,
        encoded_cols: Vec<Vec<u8>>,
        creation_time: f64,
        options: &CommitOptions,
        fresh: bool,
        data_only: bool,
    ) -> Result<CommitResult, StorageError> {
        if data.contains("\"$commitTs\"")
            || options.commit_ts
            || options.mutation_result_commit_ts
            || options
                .push
                .as_ref()
                .is_some_and(|push| push.after_images_commit_ts)
        {
            return Err(StorageError::Unsatisfiable(
                "encoded one-document commits cannot carry db.vars.commitTs".to_owned(),
            ));
        }
        let _guard = lock(&self.operation_lock);
        self.transaction_begin_unlocked()?;
        let written = self.commit_one_doc_write_encoded_unlocked(
            &table,
            &id,
            &data,
            &encoded_cols,
            creation_time,
            options,
            fresh,
            data_only,
        );

        match written {
            Ok(mut result) => match self.transaction_commit_unlocked() {
                Ok(()) => {
                    result.wal_checkpoint_due = self.wal_checkpoint_due_unlocked()?;
                    Ok(result)
                }
                Err(e) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    if self.commit_has_unlocked(result.commit_seq)? {
                        Ok(result)
                    } else {
                        Err(combine_rollback(e, rolled))
                    }
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                Err(combine_rollback(e, rolled))
            }
        }
    }

    pub(super) fn commit_ts_allocate_unlocked(&self) -> Result<i64, StorageError> {
        let floor = self
            .bootstrap_i64_read_unlocked(sql::bootstrap::COMMIT_TS_FLOOR_KEY)?
            .unwrap_or(0);
        let next =
            wall_ns()?.max(floor.checked_add(1).ok_or_else(|| {
                StorageError::Unsatisfiable("commit timestamp overflow".to_owned())
            })?);
        self.write_bootstrap_unlocked(
            sql::bootstrap::COMMIT_TS_FLOOR_KEY,
            next.to_string().as_bytes(),
        )?;
        Ok(next)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn commit_one_doc_write_encoded_unlocked(
        &self,
        table_name: &str,
        id: &str,
        data: &str,
        encoded_cols: &[Vec<u8>],
        creation_time: f64,
        options: &CommitOptions,
        fresh: bool,
        data_only: bool,
    ) -> Result<CommitResult, StorageError> {
        let table = self.runtime(table_name)?;
        validate_table_commit_source(&table.def, options)?;
        if fresh {
            self.merge_capture_insert_provenance_unlocked(
                &WriteBatch {
                    fresh_ids: vec![RowKey {
                        document_id: id.to_owned(),
                        table: table_name.to_owned(),
                    }],
                    ..WriteBatch::default()
                },
                options,
            )?;
        }
        self.doc_write_encoded_unlocked(
            table_name,
            id,
            data,
            encoded_cols,
            creation_time,
            &table,
            data_only,
        )?;
        let changes = if options.includes_changes() {
            vec![RowChange {
                op: RowChangeOp::Write,
                table: table_name.to_owned(),
                id: id.to_owned(),
                row: Some(materialized_row(id, creation_time, data)?),
            }]
        } else {
            Vec::new()
        };
        let result = self.write_commit_unlocked(vec![table_name.to_owned()], changes, options)?;
        if options.is_local() {
            let logical_clock = lock(&self.clock).now(wall_ms()?);
            self.write_dirty_head_unlocked(
                &RowKey {
                    document_id: id.to_owned(),
                    table: table_name.to_owned(),
                },
                RowChangeOp::Write,
                result.commit_seq,
                millis(logical_clock),
                logical_clock,
                fresh,
            )?;
        }
        if table.def.placement == TablePlacement::Device {
            self.origin_json_write_unlocked(
                OriginKind::DeviceDocument,
                &origin_key(&[table_name.as_bytes(), id.as_bytes()]),
                &serde_json::json!({
                    "table": table_name,
                    "id": id,
                    "data": data,
                    "columns": encoded_cols.iter().map(base64::encode).collect::<Vec<_>>(),
                    "creationTime": creation_time,
                }),
            )?;
        }
        self.origin_committed_mutation_write_unlocked(options, &result)?;
        self.write_push_envelope_unlocked(options, &result)?;
        Ok(result)
    }

    #[allow(
        clippy::too_many_lines,
        reason = "the transaction stages one ordered commit and must remain visibly atomic"
    )]
    pub(super) fn commit_unlocked(
        &self,
        batch: &WriteBatch,
        options: &CommitOptions,
    ) -> Result<CommitResult, StorageError> {
        self.validate_batch_placement(batch, options)?;
        self.merge_capture_insert_provenance_unlocked(batch, options)?;
        let changed_tables = changed_tables(batch);
        let changes = if options.includes_changes() {
            row_changes(batch)?
        } else {
            Vec::new()
        };
        for mapping in &batch.id_mappings {
            validate_ident(&mapping.table)?;
        }

        let merge_seeds = if options.is_local() && !batch.merge_ops.is_empty() {
            self.pre_capture_merge_seeds_unlocked(batch)?
        } else {
            FxHashMap::default()
        };
        let initial_merge = if options.is_local() {
            self.initial_merge_values_unlocked(batch)?
        } else {
            Vec::new()
        };

        if batch.deletes.is_empty() && batch.doc_writes.len() == 1 {
            let doc_write = &batch.doc_writes[0];
            let table = self.runtime(&doc_write.table)?;
            let data_only = is_data_only_id(&batch.data_only_ids, &doc_write.table, &doc_write.id);
            self.doc_write_unlocked(doc_write, &table, data_only)?;
        } else if batch.doc_writes.is_empty() && batch.deletes.len() == 1 {
            let delete = &batch.deletes[0];
            let table = self.runtime(&delete.table)?;
            self.write_delete_unlocked(delete, &table)?;
        } else {
            let mut doc_write_tables: FxHashMap<String, Arc<TableRuntime>> = FxHashMap::default();
            for up in &batch.doc_writes {
                if !doc_write_tables.contains_key(&up.table) {
                    let table = self.runtime(&up.table)?;
                    doc_write_tables.insert(up.table.clone(), table);
                }
            }
            let mut delete_tables: FxHashMap<String, Arc<TableRuntime>> = FxHashMap::default();
            for del in &batch.deletes {
                if !delete_tables.contains_key(&del.table) {
                    let table = self.runtime(&del.table)?;
                    delete_tables.insert(del.table.clone(), table);
                }
            }

            for doc_write in &batch.doc_writes {
                let table = &doc_write_tables[&doc_write.table];
                let data_only =
                    is_data_only_id(&batch.data_only_ids, &doc_write.table, &doc_write.id);
                self.doc_write_unlocked(doc_write, table, data_only)?;
            }
            for delete in &batch.deletes {
                let table = &delete_tables[&delete.table];
                self.write_delete_unlocked(delete, table)?;
            }
        }
        for mapping in &batch.id_mappings {
            self.id_write_unlocked(mapping)?;
            self.origin_id_mapping_write_unlocked(mapping)?;
        }
        let logical_clock = if batch.local_field_writes.is_empty() {
            0.0
        } else {
            lock(&self.clock).now(wall_ms()?)
        };
        for write in &batch.local_field_writes {
            let value_json =
                serde_json::to_string(&write.value).map_err(|error| StorageError::Decode {
                    expected: "device field JSON value",
                    index: 0,
                    got: error.to_string(),
                })?;
            self.driver.execute(
                sql::merge_state::write_local_field(),
                vec![
                    text_value(self.identity_key.read()),
                    text_value(write.table.clone()),
                    text_value(write.id.clone()),
                    text_value(write.field.clone()),
                    text_value(value_json),
                    Value::from_f64(logical_clock),
                ],
            )?;
            self.origin_local_field_write_unlocked(
                &write.table,
                &write.id,
                &write.field,
                &write.value,
            )?;
        }
        for delete in &batch.local_field_deletes {
            self.driver.execute(
                sql::merge_state::delete_local_field(),
                vec![
                    text_value(self.identity_key.read()),
                    text_value(delete.table.clone()),
                    text_value(delete.id.clone()),
                    text_value(delete.field.clone()),
                ],
            )?;
            self.origin_delete_unlocked(
                OriginKind::LocalField,
                &origin_key(&[
                    delete.table.as_bytes(),
                    delete.id.as_bytes(),
                    delete.field.as_bytes(),
                ]),
            )?;
        }
        for job in &batch.schedules {
            self.schedule_write_unlocked(job)?;
            self.origin_schedule_write_unlocked(job)?;
        }
        let mut result = self.write_commit_unlocked(changed_tables, changes, options)?;
        for restore in &batch.merge_restores {
            let definition = self.def(&restore.row.table)?;
            let field = definition
                .merge_fields
                .iter()
                .find(|field| field.field == restore.field)
                .ok_or_else(|| {
                    StorageError::Unsatisfiable(format!(
                        "CRDT restore targets undeclared field {}.{}",
                        restore.row.table, restore.field
                    ))
                })?;
            if field.kind != restore.kind {
                return Err(StorageError::Unsatisfiable(format!(
                    "CRDT restore kind changed for {}.{}",
                    restore.row.table, restore.field
                )));
            }
            if restore.clear {
                let existing = self.merge_manifest_read_unlocked(
                    &restore.row.table,
                    &restore.row.document_id,
                    &restore.field,
                )?;
                let before = existing
                    .as_ref()
                    .map(|manifest| {
                        self.merge_repository_hydrate_unlocked(manifest)
                            .map(|(field, _)| field)
                    })
                    .transpose()?;
                let lineage = self.merge_lineage_advance_unlocked(
                    &restore.row.table,
                    &restore.row.document_id,
                    &restore.field,
                    true,
                )?;
                if let (Some(existing), Some(before)) = (existing, before) {
                    let epoch = lineage.map_or_else(
                        || {
                            existing.epoch.checked_add(1).ok_or_else(|| {
                                StorageError::Unsatisfiable(
                                    "CRDT restore epoch overflow".to_owned(),
                                )
                            })
                        },
                        |scope| {
                            i64::try_from(scope.epoch).map_err(|_| {
                                StorageError::Unsatisfiable(
                                    "CRDT lineage epoch exceeds storage range".to_owned(),
                                )
                            })
                        },
                    )?;
                    let version = existing.version.checked_add(1).ok_or_else(|| {
                        StorageError::Unsatisfiable(
                            "CRDT restore manifest version overflow".to_owned(),
                        )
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
                    self.merge_change_version_write_unlocked(
                        &restore.row.table,
                        &restore.row.document_id,
                        &restore.field,
                        restore.kind,
                        &change,
                    )?;
                }
                self.merge_manifest_delete_unlocked(
                    &restore.row.table,
                    &restore.row.document_id,
                    &restore.field,
                )?;
                lock(&self.hydrated_field_cache).clear();
                continue;
            }
            let bytes = restore.bytes.as_deref().ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT restore is missing checkpoint bytes".to_owned())
            })?;
            let hash = restore.hash.as_deref().ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT restore is missing checkpoint hash".to_owned())
            })?;
            let mut hasher = Sha256::new();
            hasher.update(bytes);
            if hex(&hasher.finalize()) != hash {
                return Err(StorageError::Unsatisfiable(
                    "CRDT restore checkpoint hash mismatch".to_owned(),
                ));
            }
            let existing = self.merge_manifest_read_unlocked(
                &restore.row.table,
                &restore.row.document_id,
                &restore.field,
            )?;
            let before = existing
                .as_ref()
                .map(|manifest| {
                    self.merge_repository_hydrate_unlocked(manifest)
                        .map(|(field, _)| field)
                })
                .transpose()?
                .unwrap_or_default();
            let lineage = self.merge_lineage_advance_unlocked(
                &restore.row.table,
                &restore.row.document_id,
                &restore.field,
                false,
            )?;
            let epoch = if let Some(scope) = lineage {
                i64::try_from(scope.epoch).map_err(|_| {
                    StorageError::Unsatisfiable("CRDT lineage epoch exceeds storage range".into())
                })?
            } else {
                existing.as_ref().map_or_else(
                    || Ok(0),
                    |manifest| {
                        manifest.epoch.checked_add(1).ok_or_else(|| {
                            StorageError::Unsatisfiable("CRDT restore epoch overflow".to_owned())
                        })
                    },
                )?
            };
            let version = existing.as_ref().map_or_else(
                || Ok(1),
                |manifest| {
                    manifest.version.checked_add(1).ok_or_else(|| {
                        StorageError::Unsatisfiable(
                            "CRDT restore manifest version overflow".to_owned(),
                        )
                    })
                },
            )?;
            let wire_epoch = u64::try_from(epoch).map_err(|_| {
                StorageError::Unsatisfiable("CRDT restore epoch is invalid".to_owned())
            })?;
            let bytes = merge::rekey::rekey(bytes, wire_epoch).map_err(|error| {
                StorageError::Unsatisfiable(format!(
                    "CRDT restore checkpoint cannot be carried into its epoch: {error:?}"
                ))
            })?;
            let mut hasher = Sha256::new();
            hasher.update(&bytes);
            let hash = hex(&hasher.finalize());
            let mut doc = MergeField::default();
            doc.admit_checkpoint(&bytes)?;
            let checkpoint = crate::types::MergeCheckpoint {
                table: restore.row.table.clone(),
                row_id: restore.row.document_id.clone(),
                field: restore.field.clone(),
                kind: restore.kind,
                epoch,
                hash: hash.clone(),
                through_cursor: None,
                bytes,
                created_time: result.commit_seq,
            };
            self.merge_checkpoint_write_unlocked(&checkpoint)?;
            let frontier = doc.frontier();
            let manifest = crate::types::MergeFieldManifest {
                table: restore.row.table.clone(),
                row_id: restore.row.document_id.clone(),
                field: restore.field.clone(),
                kind: restore.kind,
                epoch,
                version,
                frontier: frontier.clone(),
                accepted_frontier: frontier,
                accepted_cursor: None,
                checkpoint: Some(crate::types::MergeCheckpointRef {
                    hash,
                    through_cursor: None,
                }),
                held: true,
            };
            self.merge_manifest_write_unlocked(&manifest)?;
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
            self.merge_change_version_write_unlocked(
                &restore.row.table,
                &restore.row.document_id,
                &restore.field,
                restore.kind,
                &change,
            )?;
            self.merge_writer_rotate_unlocked(
                &restore.row.table,
                &restore.row.document_id,
                &restore.field,
                epoch,
            )?;
            lock(&self.hydrated_field_cache).clear();
        }
        if options.is_local() {
            self.write_dirty_heads_for_batch_unlocked(result.commit_seq, batch)?;
            if !batch.merge_ops.is_empty() {
                let replica_id = self.ensure_replica_id_unlocked()?;
                result.merge_ops = self
                    .capture_initial_merge_wire_ops_unlocked(&initial_merge, result.commit_seq)?;
                let offset = initial_merge.len();
                result
                    .merge_ops
                    .extend(self.capture_merge_wire_ops_unlocked(
                        batch,
                        replica_id,
                        result.commit_seq,
                        &merge_seeds,
                        offset,
                    )?);
            } else if !initial_merge.is_empty() {
                result.merge_ops = self
                    .capture_initial_merge_wire_ops_unlocked(&initial_merge, result.commit_seq)?;
            }
        }
        for write in &batch.doc_writes {
            if self.def(&write.table)?.placement == TablePlacement::Device {
                self.origin_device_document_write_unlocked(write)?;
            }
        }
        for delete in &batch.deletes {
            if self.def(&delete.table)?.placement == TablePlacement::Device {
                self.origin_delete_unlocked(
                    OriginKind::DeviceDocument,
                    &origin_key(&[delete.table.as_bytes(), delete.id.as_bytes()]),
                )?;
            }
        }
        if options.is_local() {
            for op in &result.merge_ops {
                self.origin_json_write_unlocked(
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
                        "actorId": op.actor_id,
                        "hash": op.hash,
                        "intent": op.intent,
                    }),
                )?;
            }
        }
        self.origin_committed_mutation_write_unlocked(options, &result)?;
        self.write_push_envelope_unlocked(options, &result)?;
        #[cfg(debug_assertions)]
        self.debug_assert_rev_invariants();
        Ok(result)
    }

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
            validate_table_commit_source(&definition, options)?;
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

    pub(super) fn doc_write_unlocked(
        &self,
        doc_write: &DocWrite,
        table: &TableRuntime,
        data_only: bool,
    ) -> Result<(), StorageError> {
        let keep = self.candidate_seed_keep_unlocked(&table.def, &doc_write.id)?;
        let data = durable_doc_data(&table.def, &doc_write.data, &keep)?;
        if data_only {
            self.driver.execute(
                &table.update_data_sql,
                [
                    text_value(data),
                    text_value(self.identity_key.read()),
                    text_value(doc_write.id.clone()),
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
        params.push(text_value(doc_write.id.clone()));
        params.push(text_value(self.identity_key.read()));
        self.creation_time_note_unlocked(doc_write.creation_time);
        params.push(Value::from_f64(doc_write.creation_time));
        params.push(text_value(data));
        if cols_are_in_table_order(doc_write, table) {
            for (_, value) in &doc_write.cols {
                params.push(Value::Blob(value.encode_key()));
            }
        } else {
            let mut cols = vec![ColValue::Undefined; table.def.columns.len()];
            for (name, value) in &doc_write.cols {
                if let Some(&index) = table.column_positions.get(name) {
                    cols[index] = value.clone();
                }
            }
            for value in cols {
                params.push(Value::Blob(value.encode_key()));
            }
        }
        self.driver.execute(&table.doc_write_sql, params)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn doc_write_encoded_unlocked(
        &self,
        table_name: &str,
        id: &str,
        data: &str,
        encoded_cols: &[Vec<u8>],
        creation_time: f64,
        table: &TableRuntime,
        data_only: bool,
    ) -> Result<(), StorageError> {
        let data = durable_doc_data(&table.def, data, &[])?;
        if data_only {
            self.driver.execute(
                &table.update_data_sql,
                [
                    text_value(data),
                    text_value(self.identity_key.read()),
                    text_value(id.to_owned()),
                ],
            )?;
            if self.driver.changes() == 0 {
                return Err(StorageError::Unsatisfiable(format!(
                    "data-only update target was missing: {table_name} {id}"
                )));
            }
            return Ok(());
        }
        if encoded_cols.len() != table.def.columns.len() {
            return Err(StorageError::Decode {
                expected: "one encoded key per table column",
                index: encoded_cols.len(),
                got: format!("{} columns for {}", table.def.columns.len(), table_name),
            });
        }
        let mut params = Vec::with_capacity(4 + encoded_cols.len());
        params.push(text_value(id.to_owned()));
        params.push(text_value(self.identity_key.read()));
        self.creation_time_note_unlocked(creation_time);
        params.push(Value::from_f64(creation_time));
        params.push(text_value(data));
        for value in encoded_cols {
            params.push(Value::Blob(value.clone()));
        }
        self.driver.execute(&table.doc_write_sql, params)
    }

    pub(super) fn write_delete_unlocked(
        &self,
        delete: &DeleteIn,
        table: &TableRuntime,
    ) -> Result<(), StorageError> {
        debug_assert!(is_valid_ident(&delete.table));
        self.driver.execute(
            &table.delete_sql,
            [
                text_value(self.identity_key.read()),
                text_value(delete.id.clone()),
            ],
        )
    }

    #[cfg(debug_assertions)]
    pub(super) fn debug_assert_rev_invariants(&self) {
        let mut rows: Vec<RowKey> = Vec::new();
        let mut seen: FxHashSet<RowKey> = FxHashSet::default();
        let collected = self.driver.run_rows(
            sql::revisions::read_rev_frontiers(),
            vec![text_value(self.identity_key.read())],
            |row| {
                let frontier = row_to_rev_frontier(row)?;
                if seen.insert(frontier.key.row.clone()) {
                    rows.push(frontier.key.row);
                }
                Ok(())
            },
        );
        if collected.is_err() {
            return;
        }
        for row in &rows {
            let mut revs: Vec<RevState> = Vec::new();
            let read = self.driver.run_rows(
                sql::revisions::read_document_revs(),
                vec![
                    text_value(self.identity_key.read()),
                    text_value(row.table.clone()),
                    text_value(row.document_id.clone()),
                ],
                |data| {
                    revs.push(RevState {
                        key: RevKey {
                            rev_id: text_at(data, 0)?,
                            row: row.clone(),
                        },
                        snapshot: blob_at(data, 1)?,
                        frontier: blob_at(data, 2)?,
                        lifecycle: rev_lifecycle_at(data, 3)?,
                        updated_time: int_at(data, 10)?,
                    });
                    Ok(())
                },
            );
            if read.is_err() {
                return;
            }
            if let Err(violation) = crate::invariant::check_rev_set(&revs) {
                panic!("rev-graph invariant violated: {violation}");
            }
        }
    }
}
