use super::{
    lock, origin_key, row_to_id_mapping, sql, text_value, validate_ident, EmbeddedStore, IdMapping,
    OriginKind, StorageError, Value,
};

impl EmbeddedStore {
    pub fn id_write(&self, mapping: &IdMapping) -> Result<(), StorageError> {
        validate_ident(&mapping.table)?;
        let _guard = lock(&self.operation_lock);
        self.validate_id_mapping_table(&mapping.table)?;
        self.transaction_unlocked(|| {
            self.id_write_unlocked(mapping)?;
            self.origin_id_mapping_write_unlocked(mapping)
        })
    }

    pub(super) fn id_write_unlocked(&self, mapping: &IdMapping) -> Result<(), StorageError> {
        self.driver.execute(
            sql::replication::write_id_mapping(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(mapping.table.clone()),
                text_value(mapping.local_id.clone()),
                mapping
                    .convex_id()
                    .map_or(Value::Null, |id| text_value(id.to_owned())),
                text_value(mapping.mapping.as_str().to_owned()),
                Value::from_i64(mapping.created_time),
                Value::from_i64(mapping.updated_time),
            ],
        )
    }

    pub fn id_read(&self, table: &str, local_id: &str) -> Result<Option<IdMapping>, StorageError> {
        validate_ident(table)?;
        let _guard = lock(&self.operation_lock);
        self.validate_id_mapping_table(table)?;
        self.id_read_unlocked(table, local_id)
    }

    pub fn id_local_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        validate_ident(table)?;
        let _guard = lock(&self.operation_lock);
        self.validate_id_mapping_table(table)?;
        self.local_id_for_server_unlocked(table, server_document_id)
    }

    pub(super) fn id_read_unlocked(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<IdMapping>, StorageError> {
        self.driver.run_row(
            sql::replication::read_id_mapping(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(local_id.to_owned()),
            ],
            row_to_id_mapping,
        )
    }

    pub fn id_page_read(&self, table: &str) -> Result<Vec<IdMapping>, StorageError> {
        validate_ident(table)?;
        let mut out = Vec::new();
        let _guard = lock(&self.operation_lock);
        self.validate_id_mapping_table(table)?;
        self.driver.run_rows(
            sql::replication::read_id_mappings(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
            ],
            |row| {
                out.push(row_to_id_mapping(row)?);
                Ok(())
            },
        )?;
        Ok(out)
    }

    pub fn id_delete(&self, table: &str, local_id: &str) -> Result<(), StorageError> {
        validate_ident(table)?;
        let _guard = lock(&self.operation_lock);
        self.validate_id_mapping_table(table)?;
        self.transaction_unlocked(|| {
            self.driver.execute(
                sql::replication::delete_id_mapping(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(table.to_owned()),
                    text_value(local_id.to_owned()),
                ],
            )?;
            self.origin_delete_unlocked(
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
