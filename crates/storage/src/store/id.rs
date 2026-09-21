use super::{
    origin_key, row_to_id_mapping, sql, text_value, validate_ident, EmbeddedStore, IdMapping,
    OriginKind, StorageError, Txn, Value,
};

impl EmbeddedStore {
    pub fn id_write(&self, mapping: &IdMapping) -> Result<(), StorageError> {
        validate_ident(&mapping.table)?;
        let txn = self.lock();
        txn.validate_id_mapping_table(&mapping.table)?;
        txn.atomic(|| {
            txn.id_write(mapping)?;
            txn.origin_id_mapping_write(mapping)
        })
    }

    pub fn id_read(&self, table: &str, local_id: &str) -> Result<Option<IdMapping>, StorageError> {
        validate_ident(table)?;
        let txn = self.lock();
        txn.validate_id_mapping_table(table)?;
        txn.id_read(table, local_id)
    }

    pub fn id_local_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        validate_ident(table)?;
        let txn = self.lock();
        txn.validate_id_mapping_table(table)?;
        txn.local_id_for_server(table, server_document_id)
    }

    pub fn id_page_read(&self, table: &str) -> Result<Vec<IdMapping>, StorageError> {
        validate_ident(table)?;
        let mut out = Vec::new();
        let txn = self.lock();
        txn.validate_id_mapping_table(table)?;
        txn.driver.run_rows(
            sql::replication::read_id_mappings(),
            vec![text_value(&txn.identity_key), text_value(table)],
            |row| {
                out.push(row_to_id_mapping(row)?);
                Ok(())
            },
        )?;
        Ok(out)
    }

    pub fn id_delete(&self, table: &str, local_id: &str) -> Result<(), StorageError> {
        validate_ident(table)?;
        let txn = self.lock();
        txn.validate_id_mapping_table(table)?;
        txn.atomic(|| {
            txn.driver.execute(
                sql::replication::delete_id_mapping(),
                vec![
                    text_value(&txn.identity_key),
                    text_value(table),
                    text_value(local_id),
                ],
            )?;
            txn.origin_delete(
                OriginKind::IdMapping,
                &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
            )
        })
    }

    pub(super) fn validate_id_mapping_table(&self, table: &str) -> Result<(), StorageError> {
        if matches!(table, "_storage" | "_scheduled_functions") {
            return Ok(());
        }
        self.replicated_def(table).map(|_| ())
    }
}

impl Txn<'_> {
    pub(super) fn id_write(&self, mapping: &IdMapping) -> Result<(), StorageError> {
        self.driver.execute(
            sql::replication::write_id_mapping(),
            vec![
                text_value(&self.identity_key),
                text_value(&mapping.table),
                text_value(&mapping.local_id),
                mapping.convex_id().map_or(Value::Null, text_value),
                text_value(mapping.mapping.as_str()),
                Value::from_i64(mapping.created_time),
                Value::from_i64(mapping.updated_time),
            ],
        )
    }

    pub(super) fn id_read(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<IdMapping>, StorageError> {
        self.driver.run_row(
            sql::replication::read_id_mapping(),
            vec![
                text_value(&self.identity_key),
                text_value(table),
                text_value(local_id),
            ],
            row_to_id_mapping,
        )
    }
}
